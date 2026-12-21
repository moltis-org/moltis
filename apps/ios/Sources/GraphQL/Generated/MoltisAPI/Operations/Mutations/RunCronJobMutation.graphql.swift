// @generated
// This file was automatically generated and should not be edited.

@_exported import ApolloAPI
@_spi(Execution) @_spi(Unsafe) import ApolloAPI

extension MoltisAPI {
  nonisolated struct RunCronJobMutation: GraphQLMutation {
    static let operationName: String = "RunCronJob"
    static let operationDocument: ApolloAPI.OperationDocument = .init(
      definition: .init(
        #"mutation RunCronJob($id: String!) { cron { __typename run(id: $id) { __typename ok } } }"#
      ))

    public var id: String

    public init(id: String) {
      self.id = id
    }

    @_spi(Unsafe) public var __variables: Variables? { ["id": id] }

    nonisolated struct Data: MoltisAPI.SelectionSet {
      let __data: DataDict
      init(_dataDict: DataDict) { __data = _dataDict }

      static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.MutationRoot }
      static var __selections: [ApolloAPI.Selection] { [
        .field("cron", Cron.self),
      ] }
      static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
        RunCronJobMutation.Data.self
      ] }

      var cron: Cron { __data["cron"] }

      /// Cron
      ///
      /// Parent Type: `CronMutation`
      nonisolated struct Cron: MoltisAPI.SelectionSet {
        let __data: DataDict
        init(_dataDict: DataDict) { __data = _dataDict }

        static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.CronMutation }
        static var __selections: [ApolloAPI.Selection] { [
          .field("__typename", String.self),
          .field("run", Run.self, arguments: ["id": .variable("id")]),
        ] }
        static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
          RunCronJobMutation.Data.Cron.self
        ] }

        /// Trigger a cron job immediately.
        var run: Run { __data["run"] }

        /// Cron.Run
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
            RunCronJobMutation.Data.Cron.Run.self
          ] }

          var ok: Bool { __data["ok"] }
        }
      }
    }
  }

}