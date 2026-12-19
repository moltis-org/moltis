// @generated
// This file was automatically generated and should not be edited.

@_exported import ApolloAPI
@_spi(Execution) @_spi(Unsafe) import ApolloAPI

extension MoltisAPI {
  nonisolated struct ApproveChannelSenderMutation: GraphQLMutation {
    static let operationName: String = "ApproveChannelSender"
    static let operationDocument: ApolloAPI.OperationDocument = .init(
      definition: .init(
        #"mutation ApproveChannelSender($input: JSON!) { channels { __typename approveSender(input: $input) { __typename ok } } }"#
      ))

    public var input: JSON

    public init(input: JSON) {
      self.input = input
    }

    @_spi(Unsafe) public var __variables: Variables? { ["input": input] }

    nonisolated struct Data: MoltisAPI.SelectionSet {
      let __data: DataDict
      init(_dataDict: DataDict) { __data = _dataDict }

      static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.MutationRoot }
      static var __selections: [ApolloAPI.Selection] { [
        .field("channels", Channels.self),
      ] }
      static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
        ApproveChannelSenderMutation.Data.self
      ] }

      var channels: Channels { __data["channels"] }

      /// Channels
      ///
      /// Parent Type: `ChannelMutation`
      nonisolated struct Channels: MoltisAPI.SelectionSet {
        let __data: DataDict
        init(_dataDict: DataDict) { __data = _dataDict }

        static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.ChannelMutation }
        static var __selections: [ApolloAPI.Selection] { [
          .field("__typename", String.self),
          .field("approveSender", ApproveSender.self, arguments: ["input": .variable("input")]),
        ] }
        static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
          ApproveChannelSenderMutation.Data.Channels.self
        ] }

        var approveSender: ApproveSender { __data["approveSender"] }

        /// Channels.ApproveSender
        ///
        /// Parent Type: `BoolResult`
        nonisolated struct ApproveSender: MoltisAPI.SelectionSet {
          let __data: DataDict
          init(_dataDict: DataDict) { __data = _dataDict }

          static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.BoolResult }
          static var __selections: [ApolloAPI.Selection] { [
            .field("__typename", String.self),
            .field("ok", Bool.self),
          ] }
          static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
            ApproveChannelSenderMutation.Data.Channels.ApproveSender.self
          ] }

          var ok: Bool { __data["ok"] }
        }
      }
    }
  }

}