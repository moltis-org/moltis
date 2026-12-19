// @generated
// This file was automatically generated and should not be edited.

@_exported import ApolloAPI
@_spi(Execution) @_spi(Unsafe) import ApolloAPI

extension MoltisAPI {
  nonisolated struct RunHeartbeatMutation: GraphQLMutation {
    static let operationName: String = "RunHeartbeat"
    static let operationDocument: ApolloAPI.OperationDocument = .init(
      definition: .init(
        #"mutation RunHeartbeat { heartbeat { __typename run { __typename ok } } }"#
      ))

    public init() {}

    nonisolated struct Data: MoltisAPI.SelectionSet {
      let __data: DataDict
      init(_dataDict: DataDict) { __data = _dataDict }

      static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.MutationRoot }
      static var __selections: [ApolloAPI.Selection] { [
        .field("heartbeat", Heartbeat.self),
      ] }
      static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
        RunHeartbeatMutation.Data.self
      ] }

      var heartbeat: Heartbeat { __data["heartbeat"] }

      /// Heartbeat
      ///
      /// Parent Type: `HeartbeatMutation`
      nonisolated struct Heartbeat: MoltisAPI.SelectionSet {
        let __data: DataDict
        init(_dataDict: DataDict) { __data = _dataDict }

        static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.HeartbeatMutation }
        static var __selections: [ApolloAPI.Selection] { [
          .field("__typename", String.self),
          .field("run", Run.self),
        ] }
        static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
          RunHeartbeatMutation.Data.Heartbeat.self
        ] }

        var run: Run { __data["run"] }

        /// Heartbeat.Run
        ///
        /// Parent Type: `BoolResult`
        nonisolated struct Run: MoltisAPI.SelectionSet {
          let __data: DataDict
          init(_dataDict: DataDict) { __data = _dataDict }

          static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.BoolResult }
          static var __selections: [ApolloAPI.Selection] { [
            .field("__typename", String.self),
            .field("ok", Bool.self),
          ] }
          static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
            RunHeartbeatMutation.Data.Heartbeat.Run.self
          ] }

          var ok: Bool { __data["ok"] }
        }
      }
    }
  }

}